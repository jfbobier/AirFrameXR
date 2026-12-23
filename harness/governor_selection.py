#!/usr/bin/env python3
"""Paired CPU experiments for optional early presentation at ×2 only."""
import argparse
import csv
import math
import os
import subprocess
from collections import defaultdict
from pathlib import Path
from statistics import fmean, stdev

import governor_host as host
import governor_loop as loop
import governor_score as score

DECISIONS = ("opportunities", "advances", "early_real", "early_disturbed")
SIGNALS = ("actual_real", "prev_hold", "disturbed", "wait_T", "lag_T", "after_miss", "since_early")
OUTCOMES = ("first", "next", "fresh4", "fresh8", "fresh32", "real32", "age8", "age32",
            "tail32", "hitch32", "spacing32", "pose32")
POLICIES = ("fixed", "guarded")
COMPARISONS = [
    ("guarded_pair", "fixed_pair"), ("guarded_close", "fixed_close"),
    ("guarded_ready", "fixed_ready"), ("guarded_current", "fixed_current"),
    ("static_pair", "guarded_pair"), ("static_pair", "fixed_pair"),
    ("static_close", "guarded_close"), ("static_close", "fixed_close"),
    ("static_pair", "static_close"), ("guarded", "fixed"),
    *((p + "_" + a, p + "_" + b) for p in POLICIES
      for a, b in (("ready", "close"), ("pair", "close"), ("pair", "ready"), ("current", "pair"))),
    *((p + "_close", p) for p in POLICIES),
]


def evaluate(path):
    decisions = defaultdict(list)
    with path.open(newline="") as f:
        for r in csv.DictReader(f):
            n, k, real, disrupted = (int(r[x]) for x in DECISIONS)
            if not (0 <= real <= k <= n and 0 <= disrupted <= k):
                raise ValueError("invalid early picks")
            if r["arm"].endswith("_close") and n != k:
                raise ValueError("Close must use every optional opportunity")
            seconds = int(r["ticks"]) * float(r["period"]) / 1000
            decisions[r["case"], float(r["period"]), r["arm"]].append(
                {x + "_min": int(r[x]) * 60 / seconds for x in DECISIONS})
    for r in host.evaluate(path):
        r.update(score.mean_rows(decisions[r["case"], r["period"], r["arm"]]))
        yield r


def interval(values):
    # Random workload is the unit of analysis. No independent-trial claim
    # about frames, seeds, or links reused across scenarios.
    mean = fmean(values)
    width = 1.96 * stdev(values) / math.sqrt(len(values))
    return mean - width, mean + width


def compare(path):
    groups = score.load(path)
    factors = path.stem.startswith("factor")
    if factors:
        tests = [(k + "_close", ref + "_close") for k in score.FACTOR_NAMES
                 for ref in ("guarded", "fixed", "static") if k != ref]
    else:
        tests = COMPARISONS
    expected = score.FACTORS if factors else score.SELECTOR
    for new, base in tests:
        pairs = []
        for (_, _, period), arms in sorted(groups.items()):
            if set(arms) != expected | {"floor"}:
                raise ValueError("expected exact selector panel")
            pairs.append(host.compare(arms[new], arms[base], period))
        result = dict(suite=path.stem, arm=new, reference=base, cases=len(pairs),
                      gains=sum(x["wins"] for x in pairs),
                      failures=sum(x["fails"] for x in pairs),
                      fps_down=sum(x["fps"] < -1e-9 for x in pairs),
                      real_down=sum(x["real_fps"] < -1e-9 for x in pairs))
        for k in score.DELTAS:
            vals = [x[k] for x in pairs]
            result["delta_" + k] = fmean(vals)
            if len(vals) >= 30 and path.stem != "links":
                lo, hi = interval(vals)
            else:
                lo, hi = "", ""
            result[k + "_lo"], result[k + "_hi"] = lo, hi
        yield result


def twins(path):
    # A paired one-pick intervention is not a policy comparison. It is
    # deliberately scored separately from the full-run floor panel.
    runs = defaultdict(dict)
    with path.open(newline="") as f:
        for r in csv.DictReader(f):
            score.metrics(r)
            loop.diagnostics(r)
            host.timing(r)
            key = r["case"], float(r["period"]), int(r["seed"])
            if int(r["m"]) != 2 or r["arm"] in runs[key]:
                raise ValueError("duplicate or non-×2 outcome")
            runs[key][r["arm"]] = r
    if not runs:
        raise ValueError("empty probe")
    for (case, period, seed), arms in sorted(runs.items()):
        if set(arms) != {h + "_" + a for h in POLICIES for a in ("take", "wait")}:
            raise ValueError("missing twin")
        for h in POLICIES:
            a, b = (arms[h + "_" + s] for s in ("take", "wait"))
            if any(a[k] != b[k] for k in ("ticks", "idx", *SIGNALS)):
                raise ValueError("unmatched intervention state")
            if int(a["idx"]) < 0:
                yield None
                continue
            row = dict(suite=path.stem, case=case, period=period, seed=seed,
                       host=h, idx=int(a["idx"]), **{k: float(a[k]) for k in SIGNALS})
            for k in OUTCOMES:
                row[k] = float(a[k]) - float(b[k])
                if not math.isfinite(row[k]):
                    raise ValueError("invalid intervention metric")
            if (int(a["first"]), int(b["first"])) != (1, 0) or int(b["next"]) not in (0, 1):
                raise ValueError("expected a successful optional advance and a held control")
            row["lost_next"] = int(row["next"] < 0)
            row["saved_next"] = int(row["next"] > 0)
            yield row


def probe_summary(path):
    rows = list(twins(path))
    used = [r for r in rows if r is not None]
    if not used:
        raise ValueError(f"{path} has no complete eligible interventions")
    for h in ("both", *POLICIES):
        host_rows = [r for r in used if h == "both" or h == r["host"]]
        for ready in ("all", "late", "ready"):
            for kind in ("all", "real", "generated", "recent_hold", "uninterrupted"):
                sample = [r for r in host_rows
                          if (ready == "all" or (r["wait_T"] >= 0.35) == (ready == "ready"))
                          and (kind == "all" or
                               (kind in ("real", "generated") and bool(r["actual_real"]) == (kind == "real")) or
                               (kind in ("recent_hold", "uninterrupted") and bool(r["disturbed"]) == (kind == "recent_hold")))]
                if not sample:
                    continue
                yield dict(suite=path.stem, host=h, readiness=ready, kind=kind,
                           attempts=len(rows) if h == "both" else len(rows) // 2,
                           eligible=len(host_rows), decisions=len(sample),
                           cases=len({r["case"] for r in sample}),
                           **{k: fmean(r[k] for r in sample) for k in (*OUTCOMES, "lost_next", "saved_next")})


def changes(suite, rows):
    """Matched marginal effects in a full 2 x 2 x 2 design. One row per factor."""
    by_case = defaultdict(dict)
    for r in rows:
        by_case[r["case"]][r["arm"]] = r
    for bit, name in enumerate(("game", "head", "trim")):
        mask = 1 << bit
        item = dict(suite=suite, parameter=name, cases=len(by_case))
        for k in (*score.DELTAS, "host", "queue", "trimmed"):
            values = []
            for arms in by_case.values():
                x = [arms[n + "_close"][k] for n in score.FACTOR_NAMES]
                values.append(fmean(x[i | mask] - x[i] for i in range(8) if not (i & mask)))
            item["delta_" + k] = fmean(values)
            item[k + "_lo"], item[k + "_hi"] = interval(values)
        yield item


def tables(path):
    if path.stem.startswith("probe"):
        return {"interventions": list(probe_summary(path))}
    rows = list(evaluate(path))
    focus = list(loop.summarize(rows))
    for r in focus:
        group = [x for x in rows if x["arm"] == r["arm"]]
        for k in (*host.TIMES, *host.COUNTS, *(s + "_min" for s in DECISIONS),
                  *(p + s + "_min" for p in ("rep_", "hitch_") for s in host.STATES)):
            r[k] = fmean(x[k] for x in group)
        r["fps_down"] = sum(x["delta_fps"] < -1e-9 for x in group)
        r["real_down"] = sum(x["delta_real_fps"] < -1e-9 for x in group)
    result = {"cases": rows, "focus": focus, "comparisons": list(compare(path))}
    if path.stem.startswith("factor"):
        result["factors"] = list(changes(path.stem, rows))
    return result


def rescore(raw, out):
    records = defaultdict(list)
    for path in sorted(raw.glob("*.csv")):
        for name, rows in tables(path).items():
            records[name].extend(rows)
    if not records:
        raise ValueError("no input data")
    out.mkdir()
    for name, rows in records.items():
        score.write(out / (name + ".csv"), rows)
    count = sum(x["runs"] for x in records["focus"])
    count += sum(x["attempts"] * 2 for x in records["interventions"]
                 if x["host"] == "both" and x["readiness"] == x["kind"] == "all")
    print(count, "simulations")


def run_matrix(args):
    raw = args.out / "runs"
    raw.mkdir()
    target = args.out / "target"
    subprocess.run(["cargo", "build", "--release", "--offline", "--bin", "modes",
                    "--target-dir", target], cwd=loop.LAB, check=True)
    binary = target / "release" / ("modes.exe" if os.name == "nt" else "modes")

    def run(name, suite, first, seeds, delay, *opts, slots=2):
        panel = "intervene" if name.startswith("probe") else "selector"
        if name.startswith("factor"):
            panel = "factors"
        cmd = [binary, "--panel", panel, "--skew", "150", "--misses", "scattered",
               "--workers", str(args.workers), "--slots", str(slots), "--delay", str(delay),
               "--suite", suite, "--first", str(first), "--seeds", str(seeds), *map(str, opts)]
        if suite != "trace":
            cmd.extend(["--service-order", "source"])
        with (raw / (name + ".csv")).open("w") as f:
            subprocess.run(cmd, stdout=f, check=True)

    def hold(name, delay, *opts, slots=2):
        run(name, "random", 1301, 6, delay, "--offset", 201001, "--count", 160, *opts, slots=slots)

    if args.full:
        faults = ("--condition", "all", "--spread", 4, "--notice", 6)
        mixed = ("--failure", "mixed")
        hold("normal", 2)
        hold("faults", 1, *faults)
        run("spikes", "stress", 1501, 14, 2)
        for condition in ("clean", "all"):
            run("probe" + condition, "random", 1401, 12, 1, "--offset", 208001, "--count", 160,
                "--spread", 4, "--notice", 6, "--condition", condition)
        hold("misses", 1, "--condition", "compositor", "--spread", 4, "--notice", 6, *mixed)
        hold("feedback", 1, "--condition", "feedback", "--spread", 4)
        hold("crowded", 26, "--condition", "all", "--spread", 8, "--notice", 6, *mixed)
        hold("deep", 1, *faults, slots=4)
        hold("short", 1, *faults, "--poll", 2)
        for name, delay, condition in (("factorfaults", 1, faults), ("factornormal", 2, ())):
            run(name, "random", 1601, 4, delay, "--offset", 219001, "--count", 120, *condition)
        if args.trace:
            run("replay", "trace", 41, 20, 2, "--dir", args.trace)
            run("replayfault", "trace", 41, 20, 1, *faults, "--dir", args.trace)
        if args.profiles:
            run("links", "profiles", 91, 4, 2, "--dir", args.profiles)
    else:
        run("smoke", "built", 1, 3, 2)
        run("probesmoke", "stress", 1, 3, 2, "--condition", "all")
    return raw


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--rescore", type=Path)
    p.add_argument("--full", action="store_true")
    p.add_argument("--trace", type=Path, help="nominal grid from the recovery study")
    p.add_argument("--profiles", type=Path)
    p.add_argument("--workers", type=int, default=6)
    args = p.parse_args()
    args.out = args.out.resolve()
    args.out.mkdir()
    rescore(args.rescore or run_matrix(args), args.out / "tables")
